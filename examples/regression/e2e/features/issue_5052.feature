@check_issue_5052
Feature: Check that issue 5052 does not regress

	Scenario: A route that is being left does not see the next route's params
		Given I see the app
		And I can access regression test 5052
		When I select the link item
		And I wait 300ms
		Then I see result has the text no id
		When I wait 1500ms
		Then I see result has the text item
