@check_pr_5031
Feature: Check that PR 5031 does not regress

	Scenario: A POST form submitted without a submitter is sent as POST
		Given I see the app
		And I can access regression test 5031
		When I click the button request_submit
		And I wait 200ms
		Then I see posts has the text 1

	Scenario: navigate refuses a javascript: URL
		Given I see the app
		And I can access regression test 5031
		When I click the button javascript_url
		And I wait 200ms
		Then I see result has the text clicked
